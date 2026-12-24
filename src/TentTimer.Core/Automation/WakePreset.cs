using System.Text.Json.Serialization;

namespace TentTimer.Core;

public enum StepKind { Launch, OpenFile, OpenFolder, Website, Delay, WaitForWindow, Focus, Pointer }
public enum OnFailure { Stop, Continue, RetryOnce }
public enum WhenLocked { Wait, Skip, Stop }
public enum RunMode { Scheduled, Test, Play, Preview }

/// <summary>Immutable Windows identity captured when the user approves an executable.</summary>
public sealed record LaunchIdentity
{
    public int Version { get; init; } = 1;
    public string CanonicalPath { get; init; } = "";
    public uint VolumeSerialNumber { get; init; }
    public ulong FileId { get; init; }
    public string Sha256 { get; init; } = "";

    // Absent for protected paths, including existing approvals. A new shared grant requires review.
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public string? SharedAccessHash { get; init; }

    public bool IsValid() => Version == 1 && FileId != 0 && CanonicalPath is { Length: >= 3 and <= 2048 } &&
        (SharedAccessHash is null || SharedAccessHash.Length == 64 && SharedAccessHash.All(Uri.IsHexDigit)) &&
        char.IsAsciiLetter(CanonicalPath[0]) && CanonicalPath[1] == ':' && CanonicalPath[2] == '\\' &&
        !CanonicalPath.Any(char.IsControl) && Sha256 is { Length: 64 } && Sha256.All(Uri.IsHexDigit);
}

/// <summary>Desktop recording, unattended playback and launching other processes are separate opt-ins.</summary>
public sealed record AutomationOptions
{
    public bool WakeEnabled { get; init; }
    public bool AllowLaunch { get; init; }
    public bool RecordEnabled { get; init; }
    public bool AutoReplay { get; init; }
    public bool WhenAlreadyAwake { get; init; }
    public bool WakeAuthentication { get; init; }
    public int UnlockTimeoutSeconds { get; init; } = 300;

    public AutomationOptions Normalize()
    {
        // Turning a parent off revokes its permissions. Enabling it later must not revive old grants.
        return this with
        {
            AllowLaunch = WakeEnabled && AllowLaunch,
            AutoReplay = WakeEnabled && AutoReplay,
            RecordEnabled = WakeEnabled && RecordEnabled,
            WhenAlreadyAwake = WakeEnabled && WhenAlreadyAwake,
            WakeAuthentication = WakeEnabled && WakeAuthentication,
            UnlockTimeoutSeconds = Math.Clamp(UnlockTimeoutSeconds, 15, 1200)
        };
    }
}

public sealed record AutomationStep
{
    public StepKind Kind { get; init; }
    public string Target { get; init; } = "";
    public string Arguments { get; init; } = "";
    public bool Enabled { get; init; } = true;
    public int DelayMs { get; init; } = 2000;
    public int TimeoutSeconds { get; init; } = 30;
    public WhenLocked WhenLocked { get; init; }
    public OnFailure OnFailure { get; init; }
    public PointerAction? Pointer { get; init; }
    // Only a direct, user-approved executable can opt into noninteractive launch. Never a click or file association.
    public bool RunInBackground { get; init; }
    public LaunchIdentity? LaunchIdentity { get; init; }

    [JsonIgnore] public bool OpensTarget => Kind is StepKind.Launch or StepKind.OpenFile or StepKind.OpenFolder or StepKind.Website;
    [JsonIgnore] public bool RequiresDesktop => Kind != StepKind.Delay && !(Kind == StepKind.Launch && RunInBackground);

    public string? Validate()
    {
        if (!Enum.IsDefined(Kind) || !Enum.IsDefined(OnFailure) || !Enum.IsDefined(WhenLocked) ||
            TimeoutSeconds is < 1 or > 300 || DelayMs is < 0 or > 300_000 ||
            Kind == StepKind.Delay && DelayMs == 0 || RunInBackground && Kind != StepKind.Launch)
            return "InvalidStep";
        if (Arguments is null or { Length: > 2048 } || Arguments.Any(char.IsControl) ||
            Kind != StepKind.Launch && Arguments.Length != 0) return "InvalidArgs";
        if (Target is null or { Length: > 2048 } || Target.Any(char.IsControl) || Target != Target.Trim()) return "BadTarget";
        if (Kind == StepKind.Pointer ? Pointer is null || !Pointer.IsValid() : Pointer is not null)
            return "InvalidGesture";
        if (LaunchIdentity is not null && (Kind != StepKind.Launch || !LaunchIdentity.IsValid()))
            return "InvalidStep";
        return Kind switch
        {
            StepKind.Delay => Target.Length == 0 ? null : "BadTarget",
            StepKind.Website => Uri.TryCreate(Target, UriKind.Absolute, out var uri) &&
                uri.Scheme is "https" or "http" && uri.Host.Length != 0 && string.IsNullOrEmpty(uri.UserInfo) &&
                !Target.Contains('\\') && !Target.Contains(' ') ? null : "BadUrl",
            StepKind.OpenFolder => Local(Target) ? null : "BadPath",
            StepKind.OpenFile => Local(Target) && Documents.Contains(Path.GetExtension(Target)) ? null : "BadDocument",
            _ => Local(Target) && Target.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) &&
                 !BlockedPrograms.Contains(Target.Split('\\','/')[^1]) ? null : "BadProgram"
        };
    }

    // Only drive-qualified paths, no shell verbs, UNC shares, NT devices, shortcuts or alternate data streams.
    static bool Local(string path) =>
        path.Length >= 3 && char.IsAsciiLetter(path[0]) && path[1] == ':' && path[2] is '\\' or '/' &&
        !path.AsSpan(2).ContainsAny(":*?\"<>|") && !path.Split('\\','/').Any(x => x.EndsWith(' ') || x.EndsWith('.'));

    static readonly HashSet<string> Documents = new(StringComparer.OrdinalIgnoreCase)
    {
        ".txt",".md",".pdf",".rtf",".csv",".doc",".docx",".xlsx",".xls",".ppt",".pptx",".odt",".ods",".odp",
        ".jpeg",".jpg",".png",".webp",".gif",".bmp",".tif",".tiff",".heic",".avif",".mp3",".wav",".flac",".mp4",
        ".m4a",".mov",".avi",".mkv",".webm",".ogg",".srt",".blend",".psd",".kra",".dwg",".json",".log"
    };

    static readonly HashSet<string> BlockedPrograms = new(StringComparer.OrdinalIgnoreCase)
    {
        AppPaths.ProductName + ".exe", AppPaths.LegacyProductName + ".exe", "shutdown.exe","cmd.exe","powershell.exe","powershell_ise.exe","pwsh.exe","wscript.exe",
        "cscript.exe","mshta.exe","rundll32.exe","regsvr32.exe","schtasks.exe","msiexec.exe","conhost.exe",
        "wt.exe","wsl.exe","explorer.exe","reg.exe","taskkill.exe","logoff.exe","tsdiscon.exe","runas.exe"
    };
}

public sealed record WakePreset
{
    public const int StepLimit = 200;
    public Guid Id { get; init; } = Guid.NewGuid();
    public string Name { get; init; } = "";
    public AutomationStep[] Steps { get; init; } = [];
    // A copied preset keeps its content and task bindings, never the source profile's consent.
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
    public bool RequiresReview { get; init; }

    public string? Validate()
    {
        if (Id == Guid.Empty || string.IsNullOrWhiteSpace(Name) || Name.Length > 80 || Name.Any(char.IsControl)) return "BadName";
        if (Steps is null or { Length: < 1 or > StepLimit }) return "BadCount";
        foreach (var step in Steps)
        {
            if (step is null) return "InvalidStep";
            if (step.Validate() is { } error) return error;
        }
        return null;
    }

    public static IEnumerable<AutomationStep> FromRecording(IEnumerable<CapturedAction> actions)
    {
        foreach (var item in actions)
        {
            if (item.DelayMs > 0) yield return new() { Kind = StepKind.Delay, DelayMs = item.DelayMs };
            yield return new()
            {
                Target = item.ApplicationPath,
                Kind = item.Kind switch
                {
                    CapturedKind.Launch => StepKind.Launch,
                    CapturedKind.WaitForWindow => StepKind.WaitForWindow,
                    CapturedKind.Focus => StepKind.Focus,
                    CapturedKind.Pointer => StepKind.Pointer,
                    _ => throw new ArgumentOutOfRangeException(nameof(actions))
                },
                Pointer = item.Pointer,
                LaunchIdentity = item.Kind == CapturedKind.Launch ? item.LaunchIdentity : null,
                TimeoutSeconds = item.Pointer is { DurationMs: > 20000 } ? 60 : 30
            };
        }
    }
}

public sealed record AutomationConfig
{
    public int Version { get; init; } = 1;
    public Guid Revision { get; init; }
    public const int PresetLimit = 64;
    public AutomationOptions Options { get; init; } = new();
    public WakePreset[] Presets { get; init; } = [];

    public string? Validate()
    {
        if (Options is null || Version != 1 || Presets is null or { Length: > PresetLimit }) return "ConfigInvalid";
        var ids = new HashSet<Guid>();
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var preset in Presets)
        {
            if (preset is null || !ids.Add(preset.Id)) return "ConfigInvalid";
            if (preset.Validate() is { } error) return error;
            if (!names.Add(preset.Name.Trim())) return "DuplicateName";
        }
        return null;
    }
}
