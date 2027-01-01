using System;
using System.Linq;
using System.Collections.Generic;
using System.Globalization;
using System.Text.Json;

// This template uses only the BCL and a validated, data-only IR.
using var plan = JsonDocument.Parse(/*SPEC*/);
const string domain = "/*DOMAIN*/";
try {
    using var input = JsonDocument.Parse(Console.In.ReadToEnd());
    var values = input.RootElement;
    if (values.ValueKind != JsonValueKind.Array ||
        values.GetArrayLength() > (domain == "workflow" ? 128 : 1000))
        throw new ArgumentException("invalid input");
    object result = domain switch {
        "metrics" => Metrics(values, plan.RootElement),
        "records" => Records(values),
        "workflow" => Workflow(values, plan.RootElement),
        _ => throw new ArgumentException("unknown domain")
    };
    Console.WriteLine(JsonSerializer.Serialize(result));
    return 0;
} catch (Exception e) when (e is ArgumentException or JsonException or
    InvalidOperationException or KeyNotFoundException or OverflowException) {
    return 2;
}

static long Integer(JsonElement x) {
    // The contract accepts integral JSON numbers, including 1.0.
    if (x.ValueKind != JsonValueKind.Number || !x.TryGetDouble(out var d) ||
        !double.IsFinite(d) || d < -100000 || d > 100000 || Math.Truncate(d) != d ||
        !IsIntegralToken(x.GetRawText()))
        throw new ArgumentException("invalid integer");
    return (long)d;
}

static bool IsIntegralToken(ReadOnlySpan<char> token) {
    var exponentStart = token.IndexOfAny('e', 'E');
    var coefficient = exponentStart < 0 ? token : token[..exponentStart];
    var dot = coefficient.IndexOf('.');
    var fractionLength = dot < 0 ? 0 : coefficient.Length - dot - 1;
    var trailingZeros = 0;
    for (var i = coefficient.Length - 1; i >= 0; i--) {
        var digit = coefficient[i];
        if (digit is '.' or '-') continue;
        if (digit == '0') {
            trailingZeros++;
            continue;
        }
        if (exponentStart < 0) return fractionLength <= trailingZeros;
        return double.TryParse(token[(exponentStart + 1)..], NumberStyles.AllowLeadingSign,
            CultureInfo.InvariantCulture, out var exponent) && fractionLength - exponent <= trailingZeros;
    }
    // Zero is integral at every exponent.
    return true;
}

static string Identifier(JsonElement x) {
    var s = x.GetString() ?? throw new ArgumentException("invalid identifier");
    if (s.Length is < 1 or > 40 || s[0] is < 'a' or > 'z' ||
        !s.All(c => c is >= 'a' and <= 'z' or >= '0' and <= '9' or '_') ||
        s is "constructor" or "prototype")
        throw new ArgumentException("invalid identifier");
    return s;
}

static object Metrics(JsonElement input, JsonElement plan) {
    var numbers = input.EnumerateArray().Select(Integer).ToArray();
    var result = new Dictionary<string, long?>();
    foreach (var metric in plan.EnumerateArray()) {
        IEnumerable<long> xs = numbers;
        foreach (var step in metric.GetProperty("steps").EnumerateArray()) {
            var v = step.GetProperty("value").GetInt64();
            xs = step.GetProperty("op").GetString() switch {
                "greater_than" => xs.Where(x => x > v),
                "less_than" => xs.Where(x => x < v),
                "add" => xs.Select(x => checked(x + v)),
                "multiply" => xs.Select(x => checked(x * v)),
                _ => throw new ArgumentException("invalid metric op")
            };
        }
        var items = xs.ToArray();
        result[Identifier(metric.GetProperty("name"))] = metric.GetProperty("reduce").GetString() switch {
            "count" => items.Length, "sum" => items.Sum(),
            "min" => items.Length == 0 ? null : items.Min(),
            "max" => items.Length == 0 ? null : items.Max(),
            _ => throw new ArgumentException("invalid reduction")
        };
    }
    return result;
}

static object Records(JsonElement input) {
    var state = new Dictionary<string, long>();
    var results = new List<long?>();
    foreach (var item in input.EnumerateArray()) {
        if (item.ValueKind != JsonValueKind.Object) throw new ArgumentException("invalid operation");
        var op = item.GetProperty("op").GetString();
        string[] fields = op switch {
            "count" => ["op"], "get" or "remove" => ["op", "key"],
            "put" => ["op", "key", "value"], _ => throw new ArgumentException("unknown operation")
        };
        // Match the existing JSON object contract (distinct property names).
        var names = item.EnumerateObject().Select(p => p.Name).ToHashSet();
        if (!names.SetEquals(fields)) throw new ArgumentException("invalid fields");
        if (op == "count") { results.Add(state.Count); continue; }
        var key = Identifier(item.GetProperty("key"));
        results.Add(state.TryGetValue(key, out var previous) ? previous : null);
        if (op == "put") state[key] = Integer(item.GetProperty("value"));
        else if (op == "remove") state.Remove(key);
    }
    return new { state, results };
}

static object Workflow(JsonElement input, JsonElement plan) {
    var state = Identifier(plan.GetProperty("initial"));
    var trace = new List<string>();
    var edges = plan.GetProperty("transitions").EnumerateArray().ToDictionary(
        e => (Identifier(e.GetProperty("from")), Identifier(e.GetProperty("event"))),
        e => Identifier(e.GetProperty("to")));
    foreach (var e in input.EnumerateArray()) {
        if (!edges.TryGetValue((state, Identifier(e)), out var next))
            throw new ArgumentException("invalid event");
        state = next;
        trace.Add(state);
    }
    return new { state, trace };
}
