using System;
using System.Collections;
using System.Collections.Generic;
using System.Globalization;
using System.Text;
using System.Web.Script.Serialization;

namespace Naphtha.Installer
{
    public static class Json
    {
        public static object Parse(string text)
        {
            var reader = new JavaScriptSerializer { MaxJsonLength = int.MaxValue, RecursionLimit = 64 };
            return reader.DeserializeObject(text);
        }

        public static Dictionary<string, object> Object(object value)
        {
            return value as Dictionary<string, object> ?? new Dictionary<string, object>();
        }

        public static List<object> List(object value)
        {
            var list = new List<object>();
            var items = value as IEnumerable;
            if (items != null && !(value is string) && !(value is IDictionary))
                foreach (var item in items) list.Add(item);
            return list;
        }

        public static object Get(object owner, string key)
        {
            object value;
            return Object(owner).TryGetValue(key, out value) ? value : null;
        }

        public static string Text(object owner, string key)
        {
            var value = Get(owner, key);
            return value == null ? null : Convert.ToString(value, CultureInfo.InvariantCulture);
        }

        public static long Number(object owner, string key)
        {
            var value = Get(owner, key);
            return value == null ? 0 : Convert.ToInt64(value, CultureInfo.InvariantCulture);
        }

        public static bool Flag(object owner, string key)
        {
            var value = Get(owner, key);
            return value is bool && (bool)value;
        }

        public static List<string> Texts(object owner, string key)
        {
            var texts = new List<string>();
            foreach (var item in List(Get(owner, key))) texts.Add(Convert.ToString(item, CultureInfo.InvariantCulture));
            return texts;
        }

        public static string Write(object value)
        {
            var text = new StringBuilder();
            Write(text, value, 0);
            text.Append('\n');
            return text.ToString();
        }

        static void Write(StringBuilder text, object value, int depth)
        {
            var map = value as IDictionary<string, object>;
            if (map != null)
            {
                if (map.Count == 0) { text.Append("{}"); return; }
                text.Append("{\n");
                var first = true;
                foreach (var pair in map)
                {
                    if (!first) text.Append(",\n");
                    first = false;
                    text.Append(' ', (depth + 1) * 2);
                    Quote(text, pair.Key);
                    text.Append(": ");
                    Write(text, pair.Value, depth + 1);
                }
                text.Append('\n').Append(' ', depth * 2).Append('}');
                return;
            }
            if (value == null) { text.Append("null"); return; }
            if (value is string) { Quote(text, (string)value); return; }
            if (value is bool) { text.Append((bool)value ? "true" : "false"); return; }
            var items = value as IEnumerable;
            if (items != null)
            {
                var list = List(value);
                if (list.Count == 0) { text.Append("[]"); return; }
                text.Append("[\n");
                for (var i = 0; i < list.Count; i++)
                {
                    if (i > 0) text.Append(",\n");
                    text.Append(' ', (depth + 1) * 2);
                    Write(text, list[i], depth + 1);
                }
                text.Append('\n').Append(' ', depth * 2).Append(']');
                return;
            }
            text.Append(Convert.ToString(value, CultureInfo.InvariantCulture));
        }

        static void Quote(StringBuilder text, string value)
        {
            text.Append('"');
            foreach (var c in value)
            {
                switch (c)
                {
                    case '"': text.Append("\\\""); break;
                    case '\\': text.Append("\\\\"); break;
                    case '\n': text.Append("\\n"); break;
                    case '\r': text.Append("\\r"); break;
                    case '\t': text.Append("\\t"); break;
                    default:
                        if (c < ' ') text.Append("\\u").Append(((int)c).ToString("x4"));
                        else text.Append(c);
                        break;
                }
            }
            text.Append('"');
        }
    }
}
