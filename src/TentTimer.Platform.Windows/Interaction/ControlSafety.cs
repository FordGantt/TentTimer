namespace TentTimer.Platform.Windows;

/// <summary>Use only structural UIA metadata, never names, values or keyboard input.</summary>
internal static class ControlSafety
{
    // A payment or authentication form may use ordinary buttons outside an edit's ancestry.
    // Reject the entire visible surface in that case, including sibling controls and menus.
    static readonly string[] privateContexts =
    [
        "password", "passcode", "passkey", "passphrase", "pinentry", "pincode", "pinpad", "pinfield",
        "pininput", "pinbox", "pindialog", "enterpin", "confirmpin", "verifypin", "cardpin",
        "signin", "login", "payment", "billing", "checkout", "creditcard", "debitcard", "cardnumber",
        "cardholder", "securitycode", "wallet", "otpcode", "otpfield", "otpinput", "otpdigit", "totp",
        "onetimecode", "onetimepin", "twofactor", "multifactor", "verification", "securitykey", "keypad",
        "cvv", "cvc", "credential", "authenticat", "webauth", "secret", "mfacode", "2fa",
        "密码", "密碼", "验证", "驗證", "登录", "登入", "支付", "银行卡", "銀行卡", "付款", "动态码", "動態碼",
        "パスワード", "認証", "暗証番号", "支払い", "비밀번호", "인증", "결제", "passwort", "zahlung",
        "contraseña", "motdepasse", "pagamento", "senha", "пароль", "оплата", "كلمةالمرور"
    ];

    static string Compact(string text) =>
        text.Replace("_", "").Replace("-", "").Replace(".", "").Replace(" ", "");

    static bool PrivateMarker(string value)
    {
        if (value.Length == 0) return false;
        if (value.Length > 512) return true;
        var name = Compact(value);
        // "RootPanel" contains "otp" and "Spinner" contains "pin".
        return name.Equals("pin", StringComparison.OrdinalIgnoreCase) ||
            name.Equals("mfa", StringComparison.OrdinalIgnoreCase) ||
            name.StartsWith("otp", StringComparison.OrdinalIgnoreCase) ||
            name.EndsWith("otp", StringComparison.OrdinalIgnoreCase) ||
            privateContexts.Any(word => name.Contains(word, StringComparison.OrdinalIgnoreCase));
    }

    public static bool WindowRestricted(bool password, string id, string className) =>
        password || PrivateMarker(id) || PrivateMarker(className);

    // A native PIN pad can be built from ordinary buttons and never expose an IsPassword edit.
    // Do not retain digit keys or their order. Avoid rejecting generic widgets such as TabItem2.
    static bool NumericKey(string value)
    {
        if (value.Length == 0) return false;
        var name = Compact(value);
        if (!name.Any(char.IsDigit)) return false;
        var stem = new string(name.Where(c => !char.IsDigit(c)).ToArray()).ToLowerInvariant();
        return stem is "" or "key" or "digit" or "number" or "btn" or "button" or "digitbutton" or
            "keybutton" or "numberbutton" or "keypad" or "numpad" or "num" or "pin" or "pinbutton" or "otp";
    }

    static bool RestrictedControl(string value) =>
        value.Contains("webview", StringComparison.OrdinalIgnoreCase) ||
        value.Contains("account", StringComparison.OrdinalIgnoreCase) ||
        value.Contains("verify", StringComparison.OrdinalIgnoreCase);

    public static bool Sensitive(int type, bool password, string id, string className) =>
        type is 50003 or 50004 or 50029 or 50030 || // combo, edit, data item, document
        WindowRestricted(password, id, className) || RestrictedControl(id) || RestrictedControl(className) ||
        (type is 50000 or 50013 or 50031 && (NumericKey(id) || NumericKey(className)));

    public static bool Supported(int type, bool wheel) => type is
        50000 or 50002 or 50007 or 50011 or 50013 or 50014 or 50015 or 50019 or 50024 or 50027 or
        50031 or 50035 || (wheel && type is 50008 or 50023 or 50028 or 50036);

    public static bool ValidKey(ControlKey key, bool wheel) =>
        Supported(key.Type, wheel) && key.Id == StableId(key.Id) && !Sensitive(key.Type, false, key.Id, "");

    // Never persist paths, URLs, mail addresses or long strings of digits supplied in place of an ID.
    public static string StableId(string? id)
    {
        if (id is null or { Length: 0 or > 64 }) return "";
        int digits = 0;
        foreach (var c in id)
        {
            if (!(char.IsAsciiLetterOrDigit(c) || c is '_' or '-' or '.')) return "";
            digits = char.IsAsciiDigit(c) ? digits + 1 : 0;
            if (digits >= 6) return "";
        }
        return digits == id.Length ? "" : id;
    }

    // An anonymous control must be the sole visible control of its type. A concrete ID
    // must be unique within its type. Never fall back to another control at the same point.
    internal static int UniqueIndex(IReadOnlyList<ControlKey> candidates, ControlKey target)
    {
        var index = -1;
        for (int i = 0; i < candidates.Count; i++)
        {
            var key = candidates[i];
            if (key.Type != target.Type || target.Id.Length > 0 && key.Id != target.Id) continue;
            if (index >= 0) throw PointerScope.Denied("Ambiguous");
            index = i;
        }
        if (index < 0 || candidates[index] != target) throw PointerScope.Denied("Control");
        return index;
    }
}
