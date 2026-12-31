//! UI Automation allowlist and redaction rules shared by recording and playback.
use crate::engine::{Fault, StepResult};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ControlKey {
    pub kind: i32,
    pub id: String,
}

impl ControlKey {
    pub fn valid(&self, wheel: bool) -> bool {
        supported(self.kind, wheel)
            && self.id == stable_id(&self.id)
            && !sensitive(self.kind, false, &self.id, "")
    }
}

const PRIVATE_CONTEXTS: &[&str] = &[
    "password",
    "passcode",
    "passkey",
    "passphrase",
    "pinentry",
    "pincode",
    "pinpad",
    "pinfield",
    "pininput",
    "pinbox",
    "pindialog",
    "enterpin",
    "confirmpin",
    "verifypin",
    "cardpin",
    "signin",
    "login",
    "payment",
    "billing",
    "checkout",
    "creditcard",
    "debitcard",
    "cardnumber",
    "cardholder",
    "securitycode",
    "wallet",
    "otpcode",
    "otpfield",
    "otpinput",
    "otpdigit",
    "totp",
    "onetimecode",
    "onetimepin",
    "twofactor",
    "multifactor",
    "verification",
    "securitykey",
    "keypad",
    "cvv",
    "cvc",
    "credential",
    "authenticat",
    "webauth",
    "secret",
    "mfacode",
    "2fa",
    "密码",
    "密碼",
    "验证",
    "驗證",
    "登录",
    "登入",
    "支付",
    "银行卡",
    "銀行卡",
    "付款",
    "动态码",
    "動態碼",
    "パスワード",
    "認証",
    "暗証番号",
    "支払い",
    "비밀번호",
    "인증",
    "결제",
    "passwort",
    "zahlung",
    "contraseña",
    "motdepasse",
    "pagamento",
    "senha",
    "пароль",
    "оплата",
    "كلمةالمرور",
];

fn compact(text: &str) -> String {
    text.replace(['_', '-', '.', ' '], "").to_lowercase()
}

fn private_marker(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    if value.encode_utf16().count() > 512 {
        return true;
    }
    let name = compact(value);
    // Avoid accidental matches on RootPanel and Spinner.
    matches!(name.as_str(), "pin" | "mfa")
        || name.starts_with("otp")
        || name.ends_with("otp")
        || PRIVATE_CONTEXTS.iter().any(|word| name.contains(word))
}

pub(crate) fn window_restricted(password: bool, id: &str, class: &str) -> bool {
    password || private_marker(id) || private_marker(class)
}

fn numeric_button(value: &str) -> bool {
    if !value.chars().any(char::is_numeric) {
        return false;
    }
    let stem: String = compact(value).chars().filter(|c| !c.is_numeric()).collect();
    matches!(
        stem.as_str(),
        "" | "key"
            | "digit"
            | "number"
            | "btn"
            | "button"
            | "digitbutton"
            | "keybutton"
            | "numberbutton"
            | "keypad"
            | "numpad"
            | "num"
            | "pin"
            | "pinbutton"
            | "otp"
    )
}

pub(crate) fn sensitive(kind: i32, password: bool, id: &str, class: &str) -> bool {
    fn restricted(value: &str) -> bool {
        let value = value.to_lowercase();
        value.contains("webview") || value.contains("account") || value.contains("verify")
    }
    matches!(kind, 50003 | 50004 | 50029 | 50030)
        || window_restricted(password, id, class)
        || restricted(id)
        || restricted(class)
        || matches!(kind, 50000 | 50013 | 50031) && (numeric_button(id) || numeric_button(class))
}

pub(crate) fn supported(kind: i32, wheel: bool) -> bool {
    matches!(
        kind,
        50000
            | 50002
            | 50007
            | 50011
            | 50013
            | 50014
            | 50015
            | 50019
            | 50024
            | 50027
            | 50031
            | 50035
    ) || wheel && matches!(kind, 50008 | 50023 | 50028 | 50036)
}

/// Never retain a path, URL, email address or numeric identifier masquerading as a control ID.
pub(crate) fn stable_id(id: &str) -> &str {
    if id.is_empty() || id.len() > 64 {
        return "";
    }
    let mut digits = 0;
    for b in id.bytes() {
        if !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')) {
            return "";
        }
        digits = if b.is_ascii_digit() { digits + 1 } else { 0 };
        if digits >= 6 {
            return "";
        }
    }
    if digits == id.len() { "" } else { id }
}

pub(crate) fn unique_index(controls: &[ControlKey], target: &ControlKey) -> StepResult<usize> {
    let mut found = None;
    for (index, candidate) in controls.iter().enumerate() {
        if candidate.kind != target.kind || !target.id.is_empty() && candidate.id != target.id {
            continue;
        }
        if found.is_some() {
            return Err(Fault::new("Interaction.Ambiguous"));
        }
        found = Some(index);
    }
    found
        .filter(|&i| controls[i] == *target)
        .ok_or_else(|| Fault::new("Interaction.Control"))
}
