using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace FooBarGearRpm;

/// <summary>
/// Outer WASI stdin JSON envelope sent by VEDA.
/// </summary>
public sealed class HookRequest
{
    [JsonPropertyName("hook")]
    public string Hook { get; set; } = string.Empty;

    [JsonPropertyName("input")]
    public PanelRequest Input { get; set; } = new();
}

/// <summary>
/// Submitted form values and panel context from VEDA.
/// </summary>
public sealed class PanelRequest
{
    [JsonPropertyName("panel_id")]
    public string? PanelId { get; set; }

    [JsonPropertyName("action_id")]
    public string? ActionId { get; set; }

    [JsonPropertyName("values")]
    public Dictionary<string, string> Values { get; set; } = new();

    public double DoubleVal(string key, double fallback)
    {
        if (Values.TryGetValue(key, out var raw) &&
            double.TryParse(raw.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out var parsed) &&
            double.IsFinite(parsed))
        {
            return parsed;
        }
        return fallback;
    }
}

/// <summary>
/// Zero-unsafe fluent builder matching veda-plugin-sdk schema v1.
/// </summary>
public sealed class VedaPanel
{
    private readonly List<Dictionary<string, object>> _blocks = new();
    private readonly string _title;
    private string? _subtitle;

    private VedaPanel(string title) => _title = title;

    public static VedaPanel New(string title) => new(title);

    public VedaPanel Subtitle(string subtitle)
    {
        _subtitle = subtitle;
        return this;
    }

    public VedaPanel Stat(string label, string value, string tone = "accent")
    {
        _blocks.Add(new Dictionary<string, object>
        {
            ["kind"] = "stat",
            ["label"] = label,
            ["value"] = value,
            ["tone"] = tone,
        });
        return this;
    }

    public VedaPanel Text(string text)
    {
        _blocks.Add(new Dictionary<string, object>
        {
            ["kind"] = "text",
            ["text"] = text,
        });
        return this;
    }

    public VedaPanel Divider()
    {
        _blocks.Add(new Dictionary<string, object> { ["kind"] = "divider" });
        return this;
    }

    public VedaPanel NumberInput(
        string name,
        string label,
        double value,
        double min,
        double max,
        double step,
        string unit = "")
    {
        _blocks.Add(new Dictionary<string, object>
        {
            ["kind"] = "number_input",
            ["name"] = name,
            ["label"] = label,
            ["value"] = value.ToString("G", CultureInfo.InvariantCulture),
            ["min"] = min.ToString("G", CultureInfo.InvariantCulture),
            ["max"] = max.ToString("G", CultureInfo.InvariantCulture),
            ["step"] = step.ToString("G", CultureInfo.InvariantCulture),
            ["unit"] = unit,
        });
        return this;
    }

    public VedaPanel Button(string actionId, string label)
    {
        _blocks.Add(new Dictionary<string, object>
        {
            ["kind"] = "button",
            ["action_id"] = actionId,
            ["label"] = label,
            ["tone"] = "accent",
        });
        return this;
    }

    public string ToJson()
    {
        var payload = new Dictionary<string, object>
        {
            ["schema_version"] = 1,
            ["title"] = _title,
            ["blocks"] = _blocks,
        };
        if (!string.IsNullOrEmpty(_subtitle))
        {
            payload["subtitle"] = _subtitle;
        }
        return JsonSerializer.Serialize(payload);
    }

    public static void Run(Func<PanelRequest, VedaPanel> handler)
    {
        var raw = Console.In.ReadToEnd();
        var env = string.IsNullOrWhiteSpace(raw)
            ? new HookRequest()
            : JsonSerializer.Deserialize<HookRequest>(raw) ?? new HookRequest();
        var panel = handler(env.Input);
        Console.Out.Write(panel.ToJson());
    }
}
