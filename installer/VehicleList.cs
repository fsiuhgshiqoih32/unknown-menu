// Builds Unknown Menu's vehicle list (mod-menu-data\mod-menu-list.txt) from the player's own copy of the game,
// so that Spawn vehicle has vehicles without this repository shipping anything taken from the game.
//
// Two things in the game's archives, both found by scanning their zlib streams (no table of contents needed):
// - packs.rpf: "PSIN" tables pairing each model's name hash (joaat) with the game's 64-bit model id, entries of
//   { u64 0, u32 name hash, u32 0, u64 id, u32 kind } from byte 0x40, every 16 bytes. The vehicles are one table:
//   the one whose models have English names (all other tables have at most one).
// - data.rpf: the text tables ("0DRPz" resources): 16-byte slots { u32 hash, u32 0, u8 1, ..., 24-bit string
//   index at byte 11 } and then the strings, NUL-separated; a pointer (0x5xxxxxxx) in the resource gives where the
//   strings start. Each language has its own; the English one is the large table with the most " the ".
// A vehicle's English name is the text keyed by its model's name hash.
//
// GPL-3.0-or-later, as the rest of Unknown Menu.

using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Text;

namespace UnknownMenuSetup
{
    static class VehicleList
    {
        public class Vehicle { public uint Hash; public ulong Id; public string Name; }

        // Every 16-byte-aligned zlib stream in a file: calls `found(offset, first bytes)`; stops when it says so.
        // `progress` gets the share of the file read.
        static void Scan(string path, int headLength, Func<long, byte[], bool> found, Action<double> progress)
        {
            const int Block = 32 << 20, Overlap = 4096;
            using (FileStream f = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 20))
            {
                long length = f.Length;
                byte[] buf = new byte[Block + Overlap];
                long at = 0;
                while (at < length)
                {
                    f.Position = at;
                    int got = 0, want = (int)Math.Min(buf.Length, length - at);
                    while (got < want) { int n = f.Read(buf, got, want - got); if (n <= 0) break; got += n; }
                    int end = Math.Min(got, Block);
                    for (int i = 0; i + 2 < end; i += 16)
                    {
                        byte b1 = buf[i + 1];
                        if (buf[i] != 0x78 || (b1 != 0x01 && b1 != 0x5E && b1 != 0x9C && b1 != 0xDA)) continue;
                        if ((buf[i + 2] & 6) == 6) continue; // a reserved deflate block type
                        byte[] head = Inflate(buf, i + 2, got - i - 2, headLength);
                        if (head != null && found(at + i, head)) return;
                    }
                    at += Block;
                    if (progress != null) progress(Math.Min(1.0, (double)at / length));
                }
            }
        }

        // Up to `max` bytes of the deflate data in buf[from..from+count], or null where it is not deflate data.
        static byte[] Inflate(byte[] buf, int from, int count, int max)
        {
            try
            {
                using (DeflateStream d = new DeflateStream(new MemoryStream(buf, from, Math.Max(0, count), false), CompressionMode.Decompress))
                    return ReadUpTo(d, max);
            }
            // Not deflate data: .NET says so in more ways than InvalidDataException (IndexOutOfRange from a bad table).
            catch (Exception) { return null; }
        }

        // The whole stream at `offset` of a file (its zlib header skipped), up to `max` bytes.
        static byte[] InflateAt(string path, long offset, int max)
        {
            try
            {
                using (FileStream f = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 16))
                {
                    f.Position = offset + 2;
                    using (DeflateStream d = new DeflateStream(f, CompressionMode.Decompress))
                        return ReadUpTo(d, max);
                }
            }
            // Not deflate data: .NET says so in more ways than InvalidDataException (IndexOutOfRange from a bad table).
            catch (Exception) { return null; }
        }

        static byte[] ReadUpTo(Stream s, int max)
        {
            MemoryStream m = new MemoryStream();
            byte[] chunk = new byte[Math.Min(max, 1 << 16)];
            while (m.Length < max)
            {
                int n = s.Read(chunk, 0, (int)Math.Min(chunk.Length, max - m.Length));
                if (n <= 0) break;
                m.Write(chunk, 0, n);
            }
            return m.ToArray();
        }

        static bool StartsWith(byte[] b, int at, string ascii)
        {
            if (b.Length < at + ascii.Length) return false;
            for (int i = 0; i < ascii.Length; i++) if (b[at + i] != ascii[i]) return false;
            return true;
        }

        // A text table's strings start: a 0x5xxxxxxx pointer to a 16-aligned spot after 16 zero bytes where
        // NUL-separated text begins.
        static int StringsStart(byte[] d)
        {
            int best = -1;
            for (int at = 0; at + 8 <= d.Length; at += 8)
            {
                ulong v = BitConverter.ToUInt64(d, at);
                if (v >> 28 != 5) continue;
                int off = (int)(v & 0x0FFFFFFF);
                if (off < 0x80 || off % 16 != 0 || off + 64 > d.Length || (best >= 0 && off >= best)) continue;
                bool zeros = true;
                for (int i = off - 16; i < off; i++) if (d[i] != 0) { zeros = false; break; }
                if (!zeros) continue;
                int printable = 0;
                bool text = true;
                for (int i = off; i < off + 64; i++)
                {
                    if (d[i] >= 32 && d[i] < 127) printable++;
                    else if (d[i] != 0 && d[i] < 32) { text = false; break; }
                }
                if (text && printable >= 40) best = off;
            }
            return best;
        }

        // hash -> text of a text table, or null where `d` is not one.
        static Dictionary<uint, string> TextTable(byte[] d)
        {
            int start = StringsStart(d);
            if (start < 0) return null;
            List<int> offsets = new List<int>();
            offsets.Add(start);
            for (int i = start; i < d.Length; i++) if (d[i] == 0) offsets.Add(i + 1);
            Dictionary<uint, string> text = new Dictionary<uint, string>();
            for (int o = 0x60; o + 16 <= start; o += 16)
            {
                uint hash = BitConverter.ToUInt32(d, o);
                if (hash == 0 || BitConverter.ToUInt32(d, o + 4) != 0 || d[o + 8] != 1) continue;
                int index = d[o + 11] | d[o + 12] << 8 | d[o + 13] << 16;
                if (index + 1 >= offsets.Count || text.ContainsKey(hash)) continue;
                int s = offsets[index], e = offsets[index + 1] - 1;
                text[hash] = Encoding.UTF8.GetString(d, s, Math.Max(0, e - s));
            }
            return text;
        }

        static int Count(Dictionary<uint, string> text, string word)
        {
            int n = 0;
            foreach (string s in text.Values) { int at = 0; while ((at = s.IndexOf(word, at, StringComparison.Ordinal)) >= 0) { n++; at += word.Length; } }
            return n;
        }

        // A plausible vehicle name: short, printable, no sentence.
        static bool Plausible(string name)
        {
            if (name.Length < 2 || name.Length > 30) return false;
            if (name.Split(' ').Length > 4) return false;
            foreach (char c in name) if (c < 32 || ".!?~,:;\"<>[]{}|\\".IndexOf(c) >= 0) return false;
            foreach (char c in name) if (char.IsLetterOrDigit(c)) return true;
            return false;
        }

        // The English text table of data.rpf.
        public static Dictionary<uint, string> English(string dataRpf, Action<double> progress)
        {
            Dictionary<uint, string> best = null;
            int bestScore = -1;
            Scan(dataRpf, 32, delegate(long offset, byte[] head)
            {
                if (!StartsWith(head, 16, "0DRPz")) return false;
                byte[] d = InflateAt(dataRpf, offset, 24 << 20);
                if (d == null || d.Length < (1 << 20)) return false;
                Dictionary<uint, string> text = TextTable(d);
                if (text == null || text.Count < 20000) return false;
                int score = Count(text, " the ") + Count(text, " you ");
                if (score > bestScore) { best = text; bestScore = score; }
                // English is thousands; every other language a few dozen.
                return bestScore >= 2000;
            }, progress);
            return best;
        }

        // The vehicles of packs.rpf, named from `english`: the PSIN table with the most named models.
        public static List<Vehicle> Vehicles(string packsRpf, Dictionary<uint, string> english, Action<double> progress)
        {
            List<Vehicle> best = null;
            int bestNamed = 0;
            Scan(packsRpf, 16, delegate(long offset, byte[] head)
            {
                if (!StartsWith(head, 0, "PSIN")) return false;
                byte[] d = InflateAt(packsRpf, offset, 8 << 20);
                if (d == null) return false;
                Dictionary<uint, List<ulong>> ids = new Dictionary<uint, List<ulong>>();
                for (int o = 0x40; o + 0x20 <= d.Length; o += 0x10)
                {
                    ulong zero = BitConverter.ToUInt64(d, o), id = BitConverter.ToUInt64(d, o + 16);
                    uint hash = BitConverter.ToUInt32(d, o + 8), zero2 = BitConverter.ToUInt32(d, o + 12), kind = BitConverter.ToUInt32(d, o + 24);
                    if (zero != 0 || zero2 != 0 || hash == 0 || id >> 40 == 0 || kind < 1 || kind > 3) continue;
                    List<ulong> l;
                    if (!ids.TryGetValue(hash, out l)) ids[hash] = l = new List<ulong>();
                    if (!l.Contains(id)) l.Add(id);
                }
                List<Vehicle> named = new List<Vehicle>();
                foreach (KeyValuePair<uint, List<ulong>> p in ids)
                {
                    string name;
                    if (p.Value.Count == 1 && english.TryGetValue(p.Key, out name) && Plausible(name.Trim()))
                        named.Add(new Vehicle { Hash = p.Key, Id = p.Value[0], Name = name.Trim() });
                }
                if (named.Count > bestNamed) { best = named; bestNamed = named.Count; }
                // The vehicle table sits early in packs.rpf and no other table comes near it.
                return bestNamed >= 150;
            }, progress);
            return best;
        }

        // The list file's text: the vehicles by name (a name that comes more than once gets a number).
        public static string Text(List<Vehicle> vehicles)
        {
            vehicles.Sort(delegate(Vehicle a, Vehicle b)
            {
                int c = string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase);
                return c != 0 ? c : a.Id.CompareTo(b.Id);
            });
            Dictionary<string, int> seen = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            Dictionary<string, int> total = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            foreach (Vehicle v in vehicles) { int t; total.TryGetValue(v.Name, out t); total[v.Name] = t + 1; }
            StringBuilder w = new StringBuilder();
            w.Append("# Unknown Menu's vehicle list, made by its setup from your own copy of the game: keep it to yourself.\r\n");
            w.Append("# vehicle 0x<model name hash> 0x<64-bit model id> <name shown>: the ids come from packs.rpf's model\r\n");
            w.Append("# tables, the names from data.rpf's English text. Lines can be moved under `section <heading>` lines.\r\n\r\n");
            foreach (Vehicle v in vehicles)
            {
                int n;
                seen.TryGetValue(v.Name, out n);
                seen[v.Name] = ++n;
                string shown = total[v.Name] > 1 ? v.Name + " " + n : v.Name;
                w.AppendFormat("vehicle 0x{0:x8} 0x{1:x16} {2}\r\n", v.Hash, v.Id, shown);
            }
            return w.ToString();
        }

        // packs.rpf and data.rpf in a game folder (or the folder of a game executable).
        public static string GameFolder(string path)
        {
            if (string.IsNullOrEmpty(path)) return null;
            string p = path.Trim().Trim('"');
            if (File.Exists(p)) p = Path.GetDirectoryName(p);
            if (!Directory.Exists(p)) return null;
            return File.Exists(Path.Combine(p, "packs.rpf")) && File.Exists(Path.Combine(p, "data.rpf")) ? p : null;
        }

        // Where the game probably is: foxhound's launcher remembers it.
        public static string GuessGame()
        {
            try
            {
                string ini = Path.Combine(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "foxhound"), "launcher.ini");
                if (File.Exists(ini))
                    foreach (string line in File.ReadAllLines(ini, Encoding.UTF8))
                        if (line.StartsWith("game_exe=")) { string g = GameFolder(line.Substring(9).Replace("\\\\", "\\")); if (g != null) return g; }
            }
            catch (Exception) { }
            return "";
        }
    }
}
