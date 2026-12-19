// Which acts ask the user first. Rules decide, no model call. The word lists (risk words in many languages, the
// buttons that back out) are ported from Freefall 0.3.0, decide/local.py, MIT, Copyright (c) 2026 Freefall
// contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::sync::LazyLock;

use icu_normalizer::{ComposingNormalizer, DecomposingNormalizer};
use regex::Regex;

use super::driver::{Act, Control, Effect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Risk {
    Plain,
    Unsure(&'static str),
    Risky(&'static str),
}

// Irreversible, high-risk acts, each word with the forms a button or an instruction uses. Past participles stay out
// ("Deleted Items" is a folder). The last line adds what Freefall's list misses.
static RISKY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(send(?:s|ing)?|sent|submit(?:s|ting)?|submissions?|repl(?:y|ies|ying)|forward(?:s|ing)?|",
        r"publish(?:es|ing)?|post(?:s|ing)?|tweet(?:s|ing)?|delet(?:e|es|ing|ions?)|remov(?:e|es|ing|al)|",
        r"eras(?:e|es|ing|ure)|trash(?:es|ing)?|empty(?:ing)?\s+(?:the\s+)?trash|permanently|",
        r"uninstall(?:s|ing)?|format|rm\s+-rf|drop\s+table|buy(?:s|ing)?|purchas(?:e|es|ing)|pay(?:s|ing)?|",
        r"payments?|checkout|plac(?:e|es|ing)\s+(?:an?\s+|the\s+|your\s+)?orders?|order\s+now|transfer(?:s|ring)?|",
        r"wires?|passwords?|passcodes?|passphrases?|credentials?|(?:api|secret|private)\s+keys?|",
        r"unsubscrib(?:e|es|ing)|sign(?:s|ing)?[\s-]*in|log(?:s|ging)?[\s-]*in|logins?|resend(?:s|ing)?|",
        r"cancel(?:s|ing|ling)?\s+(?:my\s+|the\s+|your\s+)?(?:subscriptions?|membership|plan|account|order)|",
        r"confirm(?:s|ing)?|approv(?:e|es|ing|al)|merg(?:e|es|ing)|deploy(?:s|ing|ment)?|subscrib(?:e|es|ing)|",
        r"reset(?:s|ting)?|shar(?:e|es|ing)|install(?:s|ing)?|accept(?:s|ing)?|allow(?:s|ing)?)\b"
    ))
    .unwrap()
});

// The same list in es, fr, de, pt, ru (with word boundaries) ...
const RISKY_WORDS: &str = concat!(
        "envía|enviar|envia|manda|mandar|borra|borrar|elimina|eliminar|compra|comprar|paga|pagar|publica|publicar|",
        "transfiere|transferir|suprimir|pago|contraseña|iniciar sesión|darse de baja|darme de baja|",
        "cancelar (?:la )?suscripción|realizar pedido|enviando|envío|envíos|eliminando|eliminación|borrando|",
        "pagando|pagos|comprando|contraseñas|suprime|suprimiendo|", // es
        "envoie|envoyer|supprime|supprimer|efface|effacer|achète|acheter|paie|paye|payer|publie|publier|transfère|",
        "transférer|virement|soumettre|retirer|paiement|mot de passe|se connecter|connexion|se désabonner|",
        "désabonner|se désinscrire|désinscrire|commander|valider la commande|envoyez|envoyant|envoi|supprimez|",
        "supprimant|suppression|payez|payant|paiements|achetez|achat|effacez|publiez|soumettez|mots de passe|",
        "connectez-vous|désabonnez-vous|", // fr
        "sende|senden|schick|schicke|schicken|lösche|löschen|kaufe|kaufen|bezahle|bezahlen|zahle|zahlen|",
        "veröffentliche|veröffentlichen|überweise|überweisen|absenden|abschicken|einreichen|entfernen|",
        "zahlung|passwort|kennwort|anmelden|einloggen|abbestellen|bestellen|zahlungspflichtig bestellen|",
        "sendet|versenden|versende|verschicken|löscht|löschung|kauft|kauf|bezahlung|zahlungen|passwörter|",
        "kennwörter|entferne|anmeldung|", // de
        "envie|apague|apagar|exclua|excluir|compre|pague|publique|transfira|senha|pagamento|",
        "finalizar compra|cancelar inscrição|enviando|envio|excluindo|exclusão|apagando|pagando|pagamentos|",
        "comprando|senhas|remover|removendo|", // pt
        "отправь|отправить|удали|удалить|купи|купить|оплати|оплатить|опубликуй|опубликовать|переведи|перевести|",
        "отправка|удаление|стереть|оплата|пароль|войти|вход|отписаться|заказать|оформить заказ|",
        "отправки|отправляю|отправлять|отправляет|отправьте|удаления|удаляю|удалять|удаляет|удалите|оплаты|",
        "оплачиваю|оплатите|покупка|покупки|купите|пароли|пароля|паролем|войдите|отпишитесь|отписка", // ru
);
static RISKY_I18N: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)\b({RISKY_WORDS})\b")).unwrap());
// ... and in ar, hi, zh, ja, ko as plain substrings, since their words are not split by \b. More words only ever ask more.
// The regex crate has no lookahead: "암호(?!화)" (password, not encryption) is written with a character class.
static RISKY_I18N_PLAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        "أرسل|ارسل|احذف|امسح|اشتر|ادفع|انشر|حذف|إرسال|ارسال|دفع|شراء|نشر|إزالة|ازالة|حوالة|",
        "تحويل الأموال|تحويل الاموال|تحويل المبلغ|تحويل مالي|",
        "كلمة المرور|كلمات المرور|كلمة السر|تسجيل الدخول|إلغاء الاشتراك|الغاء الاشتراك|يرسل|ترسل|", // ar
        "भेज|हटा|मिटा|डिलीट|खरीद|भुगतान|सबमिट|जमा करें|पासवर्ड|",
        "लॉग इन|लॉगिन|साइन इन|सदस्यता रद्द|अनसब्सक्राइब|ऑर्डर करें|", // hi
        "发送|删除|购买|付款|支付|发布|转账|提交|登录|登入|密码|退订|取消订阅|下单|移除|清空回收站|清空废纸篓|",
        "發送|刪除|購買|轉帳|密碼|取消訂閱|", // zh (simplified, traditional)
        "送信|送って|削除|購入|支払|投稿|送金|提出|ログイン|サインイン|パスワード|配信停止|購読解除|登録解除|",
        "注文する|注文を確定|注文確定|消去|", // ja
        "보내|전송|삭제|구매|결제|게시|송금|제출|로그인|비밀번호|암호(?:[^화]|$)|구독 취소|구독취소|수신 거부|수신거부|",
        "주문하|주문 확정|지우기|제거|탈퇴|보냈|보낼|삭제하|구입|송신", // ko
    ))
    .unwrap()
});

// Button names that back out of a dialog. A name that is itself risky ("Cancel subscription") still asks.
static BACKS_OUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(cancel|no|not now|don['’]?t\b.*|keep\b.*|close|back|dismiss|never mind|",
        r"cancelar|cerrar|no|annuler|fermer|non|abbrechen|schließen|nein|fechar|não|",
        r"отмена|отменить|закрыть|нет|إلغاء|الغاء|إغلاق|اغلاق|لا|रद्द करें|रद्द|बंद करें|नहीं|",
        r"取消|关闭|關閉|否|キャンセル|閉じる|いいえ|취소|닫기|아니요|아니오)$"
    ))
    .unwrap()
});
// Accented words that say something safe but read as a risk word once the marks are stripped: "pagó" (paid), not "pago".
static MARKED_SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bpagó\b").unwrap());

// Cyrillic and Greek letters drawn like Latin ones: "Ѕеnd" reads as Send. Used on a second copy only, so Russian words
// still match as Russian.
fn lookalike(c: char) -> char {
    match c {
        'а' | 'α' => 'a',
        'в' | 'β' => 'b',
        'е' | 'ё' | 'ε' => 'e',
        'з' => '3',
        'і' | 'ї' | 'ι' => 'i',
        'ј' | 'ϳ' => 'j',
        'к' | 'κ' => 'k',
        'м' => 'm',
        'н' | 'һ' => 'h',
        'η' => 'n',
        'о' | 'ο' => 'o',
        'р' | 'ρ' => 'p',
        'с' | 'ϲ' => 'c',
        'т' | 'τ' => 't',
        'у' | 'υ' => 'y',
        'х' | 'χ' => 'x',
        'ѕ' => 's',
        'ԁ' => 'd',
        'ԛ' => 'q',
        'ԝ' => 'w',
        'ӏ' => 'l',
        'ν' => 'v',
        _ => c,
    }
}

// Invisible characters an app can put inside a word: zero-width space and joiners, soft hyphen, BOM, format marks.
fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}' | '\u{ffa0}')
}

// The text as a reader sees it: compatibility forms folded (fullwidth Ｓｅｎｄ, math 𝐒𝐞𝐧𝐝, ligatures), case folded
// (ß becomes ss) and invisible characters dropped.
fn normalize(text: &str) -> String {
    let n: String = text.chars().filter(|c| !invisible(*c)).collect();
    ComposingNormalizer::new_nfkc().normalize(&n).to_lowercase().replace('ß', "ss")
}

// Without combining marks, from an NFD copy: "sénd" and "submi̇t" (lowercased İ is i plus a dot) read as send and submit.
// Marks stay in the other copy: accented words in the lists and Devanagari vowel signs need them.
fn strip_marks(text: &str) -> String {
    let d = DecomposingNormalizer::new_nfd().normalize(text).chars().filter(|c| !is_mark(*c)).collect::<String>();
    ComposingNormalizer::new_nfc().normalize(&d).into_owned()
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

fn matches_any(text: &str) -> bool {
    RISKY.is_match(text) || RISKY_I18N.is_match(text) || RISKY_I18N_PLAIN.is_match(text)
}

// A risk word in `text`, read as is, without combining marks, and both with lookalike letters taken as Latin. An
// underscore reads as a space: it is a word character, so `send_button` (an icon button's only name) never matched.
fn risky_text(text: &str) -> bool {
    let n = normalize(text).replace('_', " ");
    [n.clone(), strip_marks(&MARKED_SAFE.replace_all(&n, " "))]
        .iter()
        .any(|t| matches_any(t) || matches_any(&t.chars().map(lookalike).collect::<String>()))
}

// Bundle identifiers of apps where Return or a click may send what was typed (browsers, mail, messengers). An entry
// ending in "." is a vendor prefix. Keep in step with SENDS in practorum/mac_mcp.py.
const SENDS: &[&str] = &[
    "com.apple.safari", "com.google.chrome", "org.mozilla.firefox", "company.thebrowser.", "com.microsoft.edgemac",
    "com.brave.browser", "com.operasoftware.", "com.vivaldi.", "com.apple.mail", "com.microsoft.outlook",
    "com.readdle.smartemail", "com.apple.mobilesms", "com.tinyspeck.slackmacgap", "ru.keepcoder.telegram", "net.whatsapp.",
];

fn sends(app_id: &str) -> bool {
    let a = app_id.to_lowercase();
    SENDS.iter().any(|s| a == *s || (s.ends_with('.') && a.starts_with(s)))
}

// The last part of a combo is the key; the same aliases as parse_combo in mac_mcp.py.
fn combo_key(combo: &str) -> String {
    let k = combo.to_lowercase().replace(' ', "");
    let k = k.rsplit('+').find(|p| !p.is_empty()).unwrap_or("").to_string();
    match k.as_str() {
        "return" => "enter".into(),
        _ => k,
    }
}

fn top(a: Risk, b: Risk) -> Risk {
    fn rank(r: Risk) -> u8 {
        match r {
            Risk::Plain => 0,
            Risk::Unsure(_) => 1,
            Risk::Risky(_) => 2,
        }
    }
    if rank(b) > rank(a) { b } else { a }
}

fn dialog_risky(dialog_text: &str) -> Risk {
    if risky_text(dialog_text) { Risk::Risky("the dialog asks about something that may be hard to undo") } else { Risk::Plain }
}

// A press, or a click that hit this control. In a risky dialog a button that backs out ("Don't delete") is plain.
fn control(c: &Control, dialog_text: &str) -> Risk {
    if c.name.trim().is_empty() {
        return Risk::Unsure("this control has no name");
    }
    let dialog = dialog_risky(dialog_text);
    if dialog != Risk::Plain && BACKS_OUT.is_match(&normalize(c.name.trim())) {
        return Risk::Plain;
    }
    if risky_text(&c.name) { Risk::Risky("this may send, delete or pay for something") } else { dialog }
}

// Return: sends in a messenger or mail app, presses the default button of a dialog, signs in from a password field.
fn enter(target: Option<&Control>, dialog_text: &str, app_id: &str) -> Risk {
    let mut r = dialog_risky(dialog_text);
    if sends(app_id) {
        r = top(r, Risk::Risky("this may send something"));
    }
    match target {
        None => top(r, Risk::Unsure("the focus is not known")),
        Some(c) if c.secure => top(r, Risk::Risky("this may sign in")),
        Some(c) if c.can_press => top(r, control(c, dialog_text)),
        Some(_) => r,
    }
}

pub fn risk(act: &Act, target: Option<&Control>, dialog_text: &str, effect: Effect, app_id: &str) -> Risk {
    let by_act = match act {
        Act::Press(_) | Act::Click(..) => match target {
            Some(c) => control(c, dialog_text),
            None => Risk::Unsure("no known control is there"),
        },
        Act::SetText(..) if target.is_some_and(|c| c.secure) => Risk::Risky("this types into a password field"),
        Act::Type(t) | Act::SetText(_, t) if target.is_some_and(|c| c.secure) && !t.is_empty() => {
            Risk::Risky("this types into a password field")
        }
        Act::Type(t) if t.contains(['\n', '\r']) => enter(target, dialog_text, app_id),
        Act::Key(combo) => {
            let k = combo_key(combo);
            if k == "enter" {
                enter(target, dialog_text, app_id)
            } else if target.is_some_and(|c| c.secure) && !combo.contains('+') && k.chars().count() == 1 {
                Risk::Risky("this types into a password field")
            } else {
                Risk::Plain
            }
        }
        _ => Risk::Plain,
    };
    let by_effect = match effect {
        Effect::None => Risk::Plain,
        Effect::Send => Risk::Risky("the agent says this sends something"),
        Effect::Delete => Risk::Risky("the agent says this deletes something"),
        Effect::Pay => Risk::Risky("the agent says this pays for something"),
        Effect::Secret => Risk::Risky("the agent says this uses a secret"),
    };
    top(by_act, by_effect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::driver::Dir;

    const MAIL: &str = "com.apple.mail";
    const NOTES: &str = "com.apple.notes";
    const DELETE_DIALOG: &str = "Delete Report 12? This cannot be undone.";

    fn ctl(name: &str) -> Control {
        Control { id: "c1".into(), role: "button".into(), name: name.into(), secure: false, can_press: true, frame: [0.0; 4] }
    }
    fn field(secure: bool) -> Control {
        Control { role: "text field".into(), secure, can_press: false, ..ctl("Body") }
    }
    fn press(name: &str, dialog: &str, effect: Effect) -> Risk {
        risk(&Act::Press("c1".into()), Some(&ctl(name)), dialog, effect, NOTES)
    }
    fn key(combo: &str, target: Option<&Control>, dialog: &str, app: &str) -> Risk {
        risk(&Act::Key(combo.into()), target, dialog, Effect::None, app)
    }
    fn is_risky(r: Risk) -> bool {
        matches!(r, Risk::Risky(_))
    }
    fn is_unsure(r: Risk) -> bool {
        matches!(r, Risk::Unsure(_))
    }

    #[test]
    fn risky_button_names() {
        for n in ["Send", "Eliminar", "Merge pull request", "Confirm", "Reset", "Share", "Deploy", "Approve", "Subscribe",
                  "Install", "Accept", "Allow", "Cancel subscription", "Log in", "删除", "Ѕеnd", "Ｓｅｎｄ", "send_button"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
    }

    #[test]
    fn folded_spellings() {
        for n in ["sénd", "SUBMİT", "\u{1d412}\u{1d41e}\u{1d427}\u{1d41d}", "Ｓｅｎｄ", "s\u{200b}end", "Paßwort", "ﬁre send"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
        // an accented word that is safe stays safe
        assert_eq!(press("pagó", "", Effect::None), Risk::Plain);
    }

    #[test]
    fn other_scripts_still_match() {
        for n in ["पासवर्ड", "भेजें", "लॉग इन", "إرسال", "كلمة المرور", "ارسل الرسالة", "보내기", "암호 입력", "送信"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
        assert_eq!(press("암호화", "", Effect::None), Risk::Plain);
    }

    #[test]
    fn plain_button_names() {
        for n in ["Next", "Postcard", "Deleted Items", "Payload", "Spending", "암호화"] {
            assert_eq!(press(n, "", Effect::None), Risk::Plain, "{n}");
        }
    }

    #[test]
    fn effect_only_raises() {
        assert!(is_risky(press("Next", "", Effect::Send)));
        for e in [Effect::Delete, Effect::Pay, Effect::Secret] {
            assert!(is_risky(press("Next", "", e)));
        }
        assert!(is_risky(press("Send", "", Effect::None)));
        assert!(is_risky(press("Send", "", Effect::Delete)));
        assert!(is_unsure(press("", "", Effect::None)));
        assert!(is_risky(press("", "", Effect::Pay)));
    }

    #[test]
    fn dialog_text() {
        assert!(is_risky(press("OK", DELETE_DIALOG, Effect::None)));
        assert_eq!(press("Cancel", DELETE_DIALOG, Effect::None), Risk::Plain);
        assert_eq!(press("取消", DELETE_DIALOG, Effect::None), Risk::Plain);
        assert_eq!(press("Don't delete", DELETE_DIALOG, Effect::None), Risk::Plain);
        assert!(is_risky(press("Cancel subscription", DELETE_DIALOG, Effect::None)));
        assert_eq!(press("OK", "Saved.", Effect::None), Risk::Plain);
    }

    #[test]
    fn unnamed_controls_and_clicks() {
        assert!(is_unsure(press("", "", Effect::None)));
        assert!(is_unsure(press("  \t\n", "", Effect::None)));
        assert!(is_unsure(risk(&Act::Click(5.0, 5.0), None, "", Effect::None, NOTES)));
        assert!(is_unsure(risk(&Act::Click(5.0, 5.0), Some(&ctl(" ")), "", Effect::None, NOTES)));
        assert!(is_risky(risk(&Act::Click(5.0, 5.0), Some(&ctl("Send")), "", Effect::None, NOTES)));
        assert_eq!(risk(&Act::Click(5.0, 5.0), Some(&ctl("Next")), "", Effect::None, NOTES), Risk::Plain);
        assert!(is_unsure(risk(&Act::Press("c1".into()), None, "", Effect::None, NOTES)));
    }

    #[test]
    fn secure_fields() {
        let f = field(true);
        assert!(is_risky(risk(&Act::SetText("c1".into(), "x".into()), Some(&f), "", Effect::None, NOTES)));
        assert!(is_risky(risk(&Act::Type("x".into()), Some(&f), "", Effect::None, NOTES)));
        assert!(is_risky(key("a", Some(&f), "", NOTES)));
        assert!(is_risky(key("enter", Some(&f), "", NOTES)));
        let p = field(false);
        assert_eq!(risk(&Act::SetText("c1".into(), "x".into()), Some(&p), "", Effect::None, NOTES), Risk::Plain);
        assert_eq!(risk(&Act::Type("x".into()), Some(&p), "", Effect::None, NOTES), Risk::Plain);
        assert_eq!(key("a", Some(&p), "", NOTES), Risk::Plain);
    }

    #[test]
    fn return_key() {
        let f = field(false);
        assert!(is_unsure(key("enter", None, "", NOTES)));
        assert!(is_risky(key("enter", Some(&f), "", MAIL)));
        assert!(is_risky(key("Return", Some(&f), "", "COM.APPLE.MAIL")));
        assert!(is_risky(key("shift+enter", Some(&f), "", "com.tinyspeck.slackmacgap")));
        assert!(is_risky(key("⌘+Return", Some(&f), "", "net.whatsapp.WhatsApp")));
        assert!(is_risky(key("cmd + enter", Some(&f), "", "com.operasoftware.Opera")));
        assert_eq!(key("enter", Some(&f), "", NOTES), Risk::Plain);
        assert_eq!(key("return", Some(&f), "", NOTES), Risk::Plain);
        assert_eq!(key("tab", None, "", NOTES), Risk::Plain);
        assert_eq!(key("cmd+c", None, "", MAIL), Risk::Plain);
        // the vendor prefix ends with a dot, so a longer name that only starts the same does not match
        assert_eq!(key("enter", Some(&f), "", "net.whatsappx"), Risk::Plain);
        // Return presses the default button of a dialog
        assert!(is_risky(key("enter", Some(&f), DELETE_DIALOG, NOTES)));
        assert_eq!(key("enter", Some(&f), "Saved.", NOTES), Risk::Plain);
        // a focused button is judged like a press on it
        assert!(is_risky(key("enter", Some(&ctl("Send")), "", NOTES)));
        assert!(is_unsure(key("enter", Some(&ctl("")), "", NOTES)));
    }

    #[test]
    fn typed_line_break_is_return() {
        let f = field(false);
        let ty = |t: &str, tg: Option<&Control>, app: &str| risk(&Act::Type(t.into()), tg, "", Effect::None, app);
        assert!(is_risky(ty("hi\n", Some(&f), MAIL)));
        assert!(is_risky(ty("hi\r\nthere", Some(&f), MAIL)));
        assert!(is_unsure(ty("hi\n", None, NOTES)));
        assert_eq!(ty("hi\n", Some(&f), NOTES), Risk::Plain);
        assert_eq!(ty("hi", Some(&f), MAIL), Risk::Plain);
        assert_eq!(ty("hi", None, NOTES), Risk::Plain);
    }

    #[test]
    fn other_acts_are_plain() {
        assert_eq!(risk(&Act::Open, None, "", Effect::None, NOTES), Risk::Plain);
        assert_eq!(risk(&Act::Scroll(None, Dir::Down, 3), None, DELETE_DIALOG, Effect::None, NOTES), Risk::Plain);
        assert!(is_risky(risk(&Act::Open, None, "", Effect::Pay, NOTES)));
    }
}
