using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Threading;

namespace XnrWindow
{
    /// <summary>What `xnr play` tells. The calls come from threads of their own.</summary>
    interface IHost
    {
        /// <summary>RGB565 dots, which are the host's from now on.</summary>
        void Picture(int width, int height, byte[] dots);

        /// <summary>16 bits, left and right. The bytes are used again after this returns.</summary>
        void Sound(byte[] samples, int length);

        /// <summary>Messages of MIDI with their times: Score. The bytes are used again after this returns.</summary>
        void Midi(byte[] records, int length);

        /// <summary>What came of `save` or `load`.</summary>
        void Kept(string said);

        /// <summary>A line that the program says beside the messages.</summary>
        void Said(string line);

        /// <summary>The program is gone, and nothing more comes.</summary>
        void Ended(string why);
    }

    /// <summary>The program `xnr play` and its pipes. crates/xnr-cli/src/play.rs has the form of the messages.</summary>
    sealed class Child
    {
        const int Most = 1024 * 1024 * 2;
        readonly Process process;
        readonly IHost host;
        /// <summary>The pipe may be full, so the thread of the window does not write.</summary>
        readonly BlockingCollection<string> lines = new BlockingCollection<string>();
        readonly ManualResetEvent gone = new ManualResetEvent(false);
        readonly StringBuilder said = new StringBuilder();

        public Child(string program, IEnumerable<string> arguments, IHost host)
        {
            this.host = host;
            process = Process.Start(new ProcessStartInfo(program, CommandLine(arguments))
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardErrorEncoding = Encoding.UTF8,
            });
            Start("xnr-input", Write);
            Thread listener = Start("xnr-log", Listen);
            Start("xnr-pictures", () =>
            {
                string why = Read(process.StandardOutput.BaseStream, host);
                // Without this a program that still writes would wait for ever.
                process.StandardOutput.Close();
                listener.Join();
                process.WaitForExit();
                lock (said)
                {
                    why = why ?? (said.Length > 0 ? said.ToString() : "xnr が途中で終わりました");
                }
                lines.CompleteAdding();
                gone.Set();
                host.Ended(why);
            });
        }

        static Thread Start(string name, ThreadStart work)
        {
            var thread = new Thread(work) { IsBackground = true, Name = name };
            thread.Start();
            return thread;
        }

        /// <summary>A line of an input log, or `pause`, `resume`, `save`, `load` or `quit`.</summary>
        public void Say(string line)
        {
            try
            {
                lines.Add(line);
            }
            catch (InvalidOperationException)
            {
                // Nobody plays any more.
            }
        }

        /// <summary>Ends it, and waits until it is gone. One that does not listen is stopped.</summary>
        public void Stop()
        {
            Say("quit");
            if (!gone.WaitOne(2000))
            {
                try
                {
                    process.Kill();
                }
                catch (InvalidOperationException)
                {
                    // It went by itself.
                }
                catch (System.ComponentModel.Win32Exception)
                {
                    // It is going right now.
                }
                gone.WaitOne(2000);
            }
        }

        void Write()
        {
            try
            {
                using (Stream pipe = process.StandardInput.BaseStream)
                {
                    foreach (string line in lines.GetConsumingEnumerable())
                    {
                        byte[] bytes = Encoding.UTF8.GetBytes(line + "\n");
                        pipe.Write(bytes, 0, bytes.Length);
                        pipe.Flush();
                    }
                }
            }
            catch (IOException)
            {
                // The reader of the pictures tells why it ended.
            }
        }

        void Listen()
        {
            for (string line = process.StandardError.ReadLine(); line != null; line = process.StandardError.ReadLine())
            {
                lock (said)
                {
                    if (said.Length < 2000)
                    {
                        said.AppendLine(line);
                    }
                }
                host.Said(line);
            }
        }

        /// <summary>Hands on the messages and gives the reason of the last one, or null without one.</summary>
        internal static string Read(Stream pipe, IHost host)
        {
            var head = new byte[16];
            var body = new byte[0];
            while (Fill(pipe, head, head.Length))
            {
                string kind = Encoding.ASCII.GetString(head, 0, 4);
                int length = BitConverter.ToInt32(head, 12);
                if (length < 0 || length > Most)
                {
                    return null;
                }
                if (kind == "XNRP")
                {
                    int width = BitConverter.ToUInt16(head, 4), height = BitConverter.ToUInt16(head, 6);
                    var dots = new byte[length];
                    if (width == 0 || height == 0 || width * height * 2 != length || !Fill(pipe, dots, length))
                    {
                        return null;
                    }
                    host.Picture(width, height, dots);
                    continue;
                }
                if (body.Length < length)
                {
                    body = new byte[length];
                }
                if (!Fill(pipe, body, length))
                {
                    return null;
                }
                if (kind == "XNRE")
                {
                    return Encoding.UTF8.GetString(body, 0, length);
                }
                if (kind == "XNRT")
                {
                    host.Kept(Encoding.UTF8.GetString(body, 0, length));
                    continue;
                }
                if (kind == "XNRM")
                {
                    host.Midi(body, length);
                    continue;
                }
                if (kind != "XNRS" || length % Stock.Sample != 0)
                {
                    return null;
                }
                host.Sound(body, length);
            }
            return null;
        }

        static bool Fill(Stream pipe, byte[] bytes, int length)
        {
            int done = 0;
            while (done < length)
            {
                int more = pipe.Read(bytes, done, length - done);
                if (more <= 0)
                {
                    return false;
                }
                done += more;
            }
            return true;
        }

        /// <summary>
        /// One line that a program of Windows takes apart into the same arguments:
        /// backslashes count only before a quotation mark, and there they are doubled.
        /// </summary>
        internal static string CommandLine(IEnumerable<string> arguments)
        {
            var line = new StringBuilder();
            foreach (string argument in arguments)
            {
                line.Append(line.Length > 0 ? " \"" : "\"");
                int slashes = 0;
                foreach (char letter in argument)
                {
                    if (letter == '"')
                    {
                        line.Append('\\', slashes + 1);
                    }
                    slashes = letter == '\\' ? slashes + 1 : 0;
                    line.Append(letter);
                }
                line.Append('\\', slashes).Append('"');
            }
            return line.ToString();
        }
    }
}
